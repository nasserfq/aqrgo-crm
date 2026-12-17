// The landing page hero: a plot map that the scroll drives from the broker's
// message, over the whole subdivision, into the table.
import { test, expect } from './fixtures';

async function scrollScene(page: import('@playwright/test').Page, at: number) {
  await page.evaluate((p) => {
    const s = document.getElementById('lscene');
    if (!s) throw new Error('no hero scene');
    window.scrollTo(0, s.offsetTop + (s.offsetHeight - window.innerHeight) * p);
  }, at);
}

test('scrolling the hero plays the message, the map and the table', async ({ page }) => {
  await page.goto('/');
  await expect(page.locator('#lscene')).toHaveClass(/scrub/);
  await expect(page.locator('#lmap')).toBeVisible();
  await expect(page.getByRole('heading', { level: 1 })).toContainText('رسالة الوسيط');
  await expect(page.locator('#lmsg')).toBeHidden();

  await scrollScene(page, 0.32);
  await expect(page.locator('#lmsg')).toBeVisible();
  await expect(page.locator('#lmsg [data-f].on').first()).toBeVisible();

  await scrollScene(page, 0.95);
  await expect(page.locator('#ltab')).toBeVisible();
  await expect(page.locator('#ltab tbody tr')).toHaveCount(4);
  await expect(page.locator('#lmsg')).toBeHidden();
  await expect(page.locator('#ltab tbody tr').last()).toHaveCSS('opacity', '1');

  // The page past the scene still works: the facts reveal as they come in.
  await page.locator('#lfacts').scrollIntoViewIfNeeded();
  await expect(page.locator('#lfacts .lfact').first()).toBeVisible();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
  expect(overflow).toBe(false);
});

test.describe('with reduced motion', () => {
  test.use({ reducedMotion: 'reduce' });

  test('the hero is still and the scroll story is left out', async ({ page }) => {
    await page.goto('/');
    await expect(page.locator('#lscene')).not.toHaveClass(/scrub/);
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
    await expect(page.locator('#ltryin')).toBeVisible();
    await expect(page.locator('#lmsg')).toBeHidden();
    await expect(page.locator('#ltab')).toBeHidden();
  });
});
