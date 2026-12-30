// The Mac app's Google sign-in: after Google, the browser asks the person to
// confirm before the one-time code goes to the aqrgo-desktop:// link, so a
// sign-in that another program opened can't finish with a single tap.
import { test, expect } from './fixtures';
import { expectNoSidewaysScroll } from './helpers';

test('a desktop sign-in waits for the person to confirm it', async ({ page, baseURL }) => {
  const email = 'mac-user@example.com';
  const hex = Buffer.from(email).toString('hex');
  await page.context().addCookies([
    { name: 'aqrgo_desktop_pending', value: `abc123:${hex}`, url: `${baseURL}/auth/google` },
  ]);

  await page.goto('/auth/google/confirm');
  await expect(page.getByRole('heading', { name: 'الدخول إلى تطبيق AQRGO على هذا الجهاز' })).toBeVisible();
  await expect(page.getByText(email)).toBeVisible();
  await expect(page.getByText('إذا لم تبدأ الدخول بـ Google')).toBeVisible();
  await expect(page.locator('a[href^="aqrgo-desktop://"]')).toHaveCount(0);
  await expectNoSidewaysScroll(page);

  await page.getByRole('button', { name: 'نعم، افتح تطبيق AQRGO' }).click();
  await expect(page.locator('#open-app')).toHaveAttribute('href', 'aqrgo-desktop://auth?code=abc123');
});
