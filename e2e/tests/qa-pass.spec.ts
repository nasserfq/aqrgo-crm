// Found in the Dec 2026 QA pass: mistyped addresses, long values and the
// phone menu.
import { test, expect } from './fixtures';
import { freshEmail, signIn, addListing, expectNoSidewaysScroll } from './helpers';

test.describe('a mistyped address', () => {
  // The browser logs the 404 itself; the app is right to send it.
  test.use({ allowedConsoleErrors: [/status of 404/] });

  test('shows an Arabic page with a way home, signed in or not', async ({ page }) => {
    for (const signedIn of [false, true]) {
      if (signedIn) await signIn(page, freshEmail('lost'));
      const res = await page.goto('/no-such-page');
      expect(res?.status()).toBe(404);
      await expect(page.getByRole('heading', { name: 'الصفحة غير موجودة' })).toBeVisible();
      await page.getByRole('link', { name: 'الصفحة الرئيسية' }).click();
      await expect(page).toHaveURL(/\/$/);
    }
  });
});

test('a very long value stays inside its row and every menu link is on screen', async ({ page }) => {
  await signIn(page, freshEmail('long'));
  const long = 'X'.repeat(160);
  await addListing(page, { 'نوع العرض': 'فيلا للبيع', 'الموقع': long, 'السعر': '1500000' });
  await expectNoSidewaysScroll(page);

  const cell = page.locator('.listings tbody td.loc').first();
  const row = page.locator('.listings tbody tr').first();
  const [c, r] = [await cell.boundingBox(), await row.boundingBox()];
  expect(c && r && c.x >= r.x - 1 && c.x + c.width <= r.x + r.width + 1, 'location cell spills out of its row').toBeTruthy();
  expect(await cell.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), 'location text spills out of its cell').toBeTruthy();

  // No nav link hides behind a sideways scroll, even on a small phone.
  const vw = page.viewportSize()?.width ?? 0;
  for (const name of ['العروض', 'موقعي', 'الفريق', /حسابي/]) {
    const box = await page.locator('.topbar nav').getByRole('link', { name }).boundingBox();
    expect(box && box.x >= 0 && box.x + box.width <= vw, `nav link ${name} is off screen`).toBeTruthy();
  }
});
