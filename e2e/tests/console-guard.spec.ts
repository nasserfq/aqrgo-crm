// Proves the console guard fails tests. Each test here breaks one rule on
// purpose, so it is marked test.fail(): it passes only if the guard fails it.
import { test } from './fixtures';

test.describe('the console guard fails a test on', () => {
  test.fail();

  test('a console error', async ({ page }) => {
    await page.goto('/');
    await Promise.all([
      page.waitForEvent('console'),
      page.evaluate(() => console.error('deliberate console error')),
    ]);
  });

  test('an uncaught exception in the page', async ({ page }) => {
    await page.goto('/');
    await page.evaluate(() => setTimeout(() => { throw new Error('deliberate page error'); }));
    await page.waitForTimeout(100);
  });

  test('a 5xx response', async ({ page }) => {
    await page.route('**/deliberately-broken', (route) => route.fulfill({ status: 503, body: 'down' }));
    await page.goto('/deliberately-broken');
  });

  test.describe(() => {
    test.use({ allowedConsoleErrors: [/.*/] });

    test('a 5xx response even when every console error is allowed', async ({ page }) => {
      await page.route('**/deliberately-broken', (route) => route.fulfill({ status: 500, body: 'oops' }));
      await page.goto('/deliberately-broken');
    });
  });
});

test.describe('the console guard lets through', () => {
  test.use({ allowedConsoleErrors: [/deliberate allowed error/] });

  test('an error the test lists as expected', async ({ page }) => {
    await page.goto('/');
    await page.evaluate(() => console.error('deliberate allowed error'));
  });
});
