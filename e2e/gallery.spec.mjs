// The app as it is used on the PC: timeline, filter, categories, viewer, trash, moving and
// undo, and the "Ver en otro dispositivo" window. Every test leaves the library as it found it.
import { test as base, expect } from '@playwright/test';

/** Fails the test if the page throws or the Content-Security-Policy blocks anything. */
const test = base.extend({
  page: async ({ page }, use) => {
    const problems = [];
    page.on('pageerror', (e) => problems.push(`page error: ${e.message}`));
    page.on('console', (m) => {
      if (/Content Security Policy|Refused to/i.test(m.text())) problems.push(`CSP: ${m.text()}`);
    });
    await use(page);
    expect(problems, problems.join('\n')).toEqual([]);
  },
});

const toast = (page) => page.locator('#toast-text');
const cell = (page, i) => page.locator(`#view-photos .cell[data-i="${i}"]`);

async function openPhotos(page) {
  await page.goto('/#/fotos');
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
}

/** Opens the viewer on the n-th item of the timeline and checks it is the expected file. */
async function openViewer(page, i, name) {
  await cell(page, i).click();
  await expect(page.locator('#viewer')).toBeVisible();
  await expect(page.locator('#v-name')).toHaveText(name);
}

test('the timeline, its counts and the security headers', async ({ page, request }) => {
  await openPhotos(page);
  await expect(page.locator('#lib-stats')).toHaveText('7 elementos en total · 4 en la cronología (1 vídeo)');
  await expect(page.locator('#view-photos .cell')).toHaveCount(4);
  // the months of the side index
  await expect(page.locator('#index')).toBeVisible();
  await expect(page.locator('#index-list')).toContainText('2024');
  await expect(page.locator('#index-list')).toContainText('Marzo');
  // a thumbnail is really generated
  const thumb = await request.get(await cell(page, 1).locator('img').getAttribute('src'));
  expect(thumb.status()).toBe(200);
  expect(thumb.headers()['content-type']).toContain('image/jpeg');
  const res = await request.get('/');
  expect(res.headers()['content-security-policy']).toContain("script-src 'self'");
  expect(res.headers()['x-frame-options']).toBe('DENY');
});

test('the photos / videos filter', async ({ page }) => {
  await openPhotos(page);
  await page.locator('#filter button[data-f="video"]').click();
  await expect(page.locator('#view-sub')).toHaveText('1 vídeo');
  await page.locator('#filter button[data-f="image"]').click();
  await expect(page.locator('#view-sub')).toHaveText('3 fotos');
  await page.locator('#filter button[data-f="all"]').click();
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
});

test('categories, with the hidden ones collapsed', async ({ page }) => {
  await page.goto('/#/categorias');
  const list = page.locator('#cat-list');
  await expect(list.locator('.cat')).toHaveCount(2);
  await expect(list).toContainText('Favoritas');
  await expect(list).toContainText('Roma');
  await expect(list).not.toContainText('Privadas');
  await expect(page.locator('.cat-toggle')).toContainText('Ocultas');
  await page.locator('.cat-toggle').click();
  await expect(list).toContainText('Privadas');
  await page.locator('.cat-toggle').click();
  await list.locator('.cat', { hasText: 'Roma' }).click();
  await expect(page.locator('#view-title')).toHaveText('Roma');
  await expect(page.locator('#view-sub')).toHaveText('Julio 2024 · 1 elemento');
  await page.locator('#btn-back').click();
  await expect(page).toHaveURL(/#\/categorias$/);
});

test('the viewer: keys, information and closing', async ({ page }) => {
  await openPhotos(page);
  await openViewer(page, 1, 'IMG_20240306_101010.png');
  await expect(page.locator('#v-date')).toContainText('6 mar 2024');
  await page.keyboard.press('ArrowRight');
  await expect(page.locator('#v-name')).toHaveText('IMG_20240305_101010.png');
  await page.keyboard.press('ArrowLeft');
  await expect(page.locator('#v-name')).toHaveText('IMG_20240306_101010.png');
  await page.keyboard.press('i');
  await expect(page.locator('#v-info')).toBeVisible();
  await expect(page.locator('#v-info')).toContainText('2024');
  await page.keyboard.press('i');
  await page.keyboard.press('Escape');
  await expect(page.locator('#viewer')).toBeHidden();
});

test('send to the trash and undo from the message', async ({ page }) => {
  await openPhotos(page);
  await openViewer(page, 2, 'IMG_20240305_101010.png');
  await page.keyboard.press('Delete');
  await expect(toast(page)).toHaveText('1 elemento movido a la papelera');
  await page.locator('#toast-action').click();
  await expect(toast(page)).toHaveText('Hecho, se ha deshecho');
  await page.keyboard.press('Escape');
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
  await expect(page.locator('#trash-count')).toHaveText('');
});

test('the trash view: restore puts the photo back', async ({ page }) => {
  await openPhotos(page);
  // select with Ctrl+click, then the Delete key
  await cell(page, 3).click({ modifiers: ['Control'] });
  await expect(page.locator('#sel-count')).toHaveText('1 seleccionado');
  await page.keyboard.press('Delete');
  await expect(toast(page)).toHaveText('1 elemento movido a la papelera');
  await expect(page.locator('#trash-count')).toHaveText('1');
  await expect(page.locator('#view-sub')).toHaveText('3 elementos');

  await page.locator('a[href="#/papelera"]').first().click();
  await expect(page.locator('#view-title')).toHaveText('Papelera');
  await expect(page.locator('#view-sub')).toHaveText('1 elemento');
  await page.locator('#view-trash .cell').first().click();
  await expect(page.locator('#v-name')).toHaveText('IMG_20231224_200000.png');
  await page.keyboard.press('Delete'); // in the trash, Delete restores
  await expect(toast(page)).toHaveText('1 elemento restaurado a su carpeta');
  await expect(page.locator('#view-trash .g-empty')).toContainText('La papelera está vacía');
  await page.locator('a[href="#/fotos"]').first().click();
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
});

test('move to a new event, see it in categories, then undo', async ({ page }) => {
  await openPhotos(page);
  await openViewer(page, 1, 'IMG_20240306_101010.png');
  await page.keyboard.press('m');
  await expect(page.locator('#move-dialog')).toBeVisible();
  await page.locator('.mv-row.new').click();
  await page.locator('#mv-name').fill('Cumpleaños');
  await page.locator('#mv-kind button[data-k="event"]').click();
  await page.locator('#mv-form button[type="submit"]').click();
  await expect(toast(page)).toHaveText('1 elemento movido a Cumpleaños');
  await page.locator('#toast-action').click();
  await expect(toast(page)).toHaveText('Hecho, se ha deshecho');
  await page.keyboard.press('Escape');

  // the same move, kept this time, then taken out of the category again
  await openViewer(page, 1, 'IMG_20240306_101010.png');
  await page.keyboard.press('m');
  await page.locator('.mv-row.new').click();
  await page.locator('#mv-name').fill('Cumpleaños');
  await page.locator('#mv-form button[type="submit"]').click();
  await expect(toast(page)).toHaveText('1 elemento movido a Cumpleaños');
  await page.keyboard.press('Escape');
  await expect(page.locator('#view-sub')).toHaveText('3 elementos');
  await page.goto('/#/categorias');
  await page.locator('#cat-list .cat', { hasText: 'Cumpleaños' }).click();
  await expect(page.locator('#view-sub')).toHaveText('Marzo 2024 · 1 elemento');
  await page.locator('#view-category .cell').first().click({ modifiers: ['Control'] });
  await page.locator('#sel-out').click();
  await expect(toast(page)).toHaveText('1 elemento devuelto a Fotos y vídeos');
  await page.goto('/#/fotos');
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
});

test('invalid category names are explained, not applied', async ({ page }) => {
  await openPhotos(page);
  await openViewer(page, 1, 'IMG_20240306_101010.png');
  await page.keyboard.press('m');
  await page.locator('.mv-row.new').click();
  await page.locator('#mv-name').fill('Papelera');
  await page.locator('#mv-kind button[data-k="collection"]').click();
  await page.locator('#mv-form button[type="submit"]').click();
  await expect(page.locator('#mv-error')).not.toBeEmpty();
  await page.keyboard.press('Escape');
  await expect(page.locator('#move-dialog')).toBeHidden();
});

test('"Ver en otro dispositivo" warns that it is for home use', async ({ page }) => {
  await openPhotos(page);
  await page.locator('#btn-remote').click();
  await expect(page.locator('#modal')).toBeVisible();
  await expect(page.locator('.home-only')).toContainText('Pensado para casa');
  // network access stays off in the tests (turning it on would open the port to the network)
  await expect(page.locator('#lan-toggle')).not.toBeChecked();
  await expect(page.locator('#remote-off')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.locator('#modal')).toBeHidden();
});

test('reading the disk again', async ({ page }) => {
  await openPhotos(page);
  await page.locator('#btn-rescan').click();
  await expect(toast(page)).toHaveText('Biblioteca actualizada');
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
});

// The server's answers are simulated here, so the tests never depend on GitHub nor replace the
// executable; the real download and swap are tested in src-tauri (tests/updater.rs, self_update.rs).
const current = '1.3.0';
const update = { current, phase: 'idle', error: null, downloaded: 0, latest: null, size: null };
const found = { ...update, phase: 'available', latest: '1.4.0', size: 16_000_000 };
const answer = (page, url, body) => page.route(url, (r) => r.fulfill({ json: typeof body === 'function' ? body() : body }));

test('"Buscar actualizaciones" when there is nothing new', async ({ page }) => {
  await answer(page, '**/api/update', update);
  await answer(page, '**/api/update/check', { ...update, phase: 'latest' });
  await openPhotos(page);
  await page.locator('#btn-update').click();
  await expect(page.locator('#up-text')).toHaveText('Tienes la última versión (1.3.0).');
  await expect(page.locator('#up-install')).toBeHidden();
  await page.keyboard.press('Escape');
  await expect(page.locator('#update-dialog')).toBeHidden();
});

test('a new version: download, restart and reload', async ({ page }) => {
  // what the server says each time it is asked: the old one, nothing while it restarts, the new one
  const steps = [update, { ...found, phase: 'downloading', downloaded: 8_000_000 }, { ...found, phase: 'restarting' }, null, { ...update, current: '1.4.0' }];
  await page.route('**/api/update', (r) => {
    const s = steps.length > 1 ? steps.shift() : steps[0];
    return s ? r.fulfill({ json: s }) : r.abort();
  });
  await answer(page, '**/api/update/check', found);
  await answer(page, '**/api/update/install', { ...found, phase: 'downloading' });
  await openPhotos(page);
  await page.locator('#btn-update').click();
  await expect(page.locator('#up-text')).toHaveText('Hay una versión nueva: 1.4.0 (16.0 MB). Tienes la 1.3.0.');
  await expect(page.locator('#up-note')).toContainText('Tus fotos no se tocan');
  const reloaded = page.waitForEvent('load');
  await page.locator('#up-install').click();
  await expect(page.locator('#up-text')).toHaveText('Descargando la versión 1.4.0… 50 %');
  await expect(page.locator('#up-text')).toContainText('Reiniciando');
  await reloaded;
  await expect(page.locator('#update-dialog')).toBeHidden();
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
});

test('an update that fails is explained and can be tried again', async ({ page }) => {
  await answer(page, '**/api/update', update);
  await answer(page, '**/api/update/check', found);
  await answer(page, '**/api/update/install', { ...found, phase: 'failed', error: 'La descarga se ha interrumpido. Vuelve a intentarlo.' });
  await openPhotos(page);
  await page.locator('#btn-update').click();
  await page.locator('#up-install').click();
  await expect(page.locator('#up-text')).toHaveText('La descarga se ha interrumpido. Vuelve a intentarlo.');
  await expect(page.locator('#up-install')).toBeVisible();
  await page.locator('#up-close').click();
  await expect(page.locator('#update-dialog')).toBeHidden();
});

test('a trash that takes a moment to load', async ({ page }) => {
  await page.route('**/api/trash', async (r) => { await new Promise((ok) => setTimeout(ok, 500)); await r.continue(); });
  await openPhotos(page);
  await page.locator('a[href="#/papelera"]').first().click();
  await expect(page.locator('#view-trash .g-empty')).toContainText('La papelera está vacía');
});
