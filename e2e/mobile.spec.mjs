// The app on a phone: bottom navigation, the side index as a drawer, and swiping in the viewer.
import { test, expect } from '@playwright/test';

/** A finger swipe on the viewer (pointer events of type "touch", as a phone sends them). */
async function swipe(page, dx, dy = 0) {
  await page.locator('#v-stage').evaluate(async (stage, [dx, dy]) => {
    const r = stage.getBoundingClientRect();
    const x0 = r.left + r.width / 2, y0 = r.top + r.height / 2;
    const fire = (type, x, y) => stage.dispatchEvent(new PointerEvent(type, { pointerId: 7, pointerType: 'touch', isPrimary: true, clientX: x, clientY: y, bubbles: true, cancelable: true }));
    fire('pointerdown', x0, y0);
    for (let i = 1; i <= 8; i++) {
      await new Promise((res) => setTimeout(res, 16));
      fire('pointermove', x0 + (dx * i) / 8, y0 + (dy * i) / 8);
    }
    fire('pointerup', x0 + dx, y0 + dy);
  }, [dx, dy]);
}

test('navigation and the index drawer', async ({ page }) => {
  await page.goto('/#/fotos');
  await expect(page.locator('#view-sub')).toHaveText('4 elementos');
  await expect(page.locator('#bottomnav')).toBeVisible();
  await expect(page.locator('#index')).toBeHidden();
  await page.locator('#btn-index').click();
  await expect(page.locator('#index')).toBeVisible();
  await page.locator('#index-list').getByText('2023').click();
  await page.locator('#index-list').getByText('Diciembre').click();
  // on a phone the drawer closes after choosing
  await expect(page.locator('#index')).toBeHidden();
  await page.locator('#bottomnav a[href="#/categorias"]').click();
  await expect(page.locator('#view-title')).toHaveText('Categorías');
});

test('swiping changes photo and swiping down closes', async ({ page }) => {
  await page.goto('/#/fotos');
  await page.locator('#view-photos .cell[data-i="1"]').click();
  await expect(page.locator('#v-name')).toHaveText('IMG_20240306_101010.png');
  await swipe(page, -260);
  await expect(page.locator('#v-name')).toHaveText('IMG_20240305_101010.png');
  await swipe(page, 260);
  await expect(page.locator('#v-name')).toHaveText('IMG_20240306_101010.png');
  // too short: the photo snaps back
  await swipe(page, -20);
  await expect(page.locator('#v-name')).toHaveText('IMG_20240306_101010.png');
  // let it finish snapping back (catching a photo mid-animation carries on sideways, on purpose)
  await page.waitForTimeout(400);
  await swipe(page, 0, 320);
  await expect(page.locator('#viewer')).toBeHidden();
});
