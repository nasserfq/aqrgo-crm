// A long table draws one page of rows and loads the rest as you scroll,
// and pages travel compressed.
import { test, expect } from './fixtures';
import { freshEmail, signIn, expectNoSidewaysScroll } from './helpers';

const PAGE_SIZE = 100;
const EXTRA = 5;

test('a long table shows the newest rows first and loads the rest on scroll', async ({ page }) => {
  await signIn(page, freshEmail('long'));
  // Seed through the same form the page posts, with the page's own session.
  for (let i = 1; i <= PAGE_SIZE + EXTRA; i++) {
    const res = await page.request.post('/listings/new', {
      form: { offer_type: 'أرض للبيع', location: `حي رقم ${i}`, listed_on: '2026-11-13', status: 'available' },
      maxRedirects: 0,
    });
    expect(res.status()).toBe(303);
  }

  await page.goto('/');
  const rows = page.locator('#rows tr[onclick]');
  await expect(rows).toHaveCount(PAGE_SIZE);
  await expect(page.locator('.count b')).toHaveText(String(PAGE_SIZE + EXTRA));
  await expect(rows.first()).toContainText(`حي رقم ${PAGE_SIZE + EXTRA}`);
  const more = page.locator('#rows tr.more');
  await expect(more).toContainText(`يظهر ${PAGE_SIZE} من ${PAGE_SIZE + EXTRA}`);

  await more.scrollIntoViewIfNeeded();
  await expect(rows).toHaveCount(PAGE_SIZE + EXTRA);
  await expect(more).toHaveCount(0);
  await expect(rows.last()).toContainText('حي رقم 1');
  await expect(page.locator('.count b')).toHaveText(String(PAGE_SIZE + EXTRA));
  await expectNoSidewaysScroll(page);

  // A search starts from its own first page.
  await page.getByLabel('بحث').fill('حي رقم 10');
  await expect(rows).toHaveCount(7); // 10, 100 to 105
  await expect(more).toHaveCount(0);
});

test('pages, styles and scripts arrive compressed', async ({ page }) => {
  for (const path of ['/', '/static/app.css', '/static/htmx-2.0.4.js']) {
    const res = await page.request.get(path, { headers: { 'accept-encoding': 'br, gzip' } });
    expect(res.ok()).toBeTruthy();
    expect(res.headers()['content-encoding'], path).toMatch(/^(br|gzip)$/);
  }
});
