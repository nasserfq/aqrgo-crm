// Fixes from the Dec 2026 outside QA report: the landing "try it" box, the
// web paste box, brand order, login page links, the code resend wait, the
// platform belt read once by screen readers, and a styled 404 page.
import { test, expect } from './fixtures';
import { freshEmail, signIn, submitCode } from './helpers';

const LEAD = 'أرض للبيع بالملقا، مخطط 2456، 625م';

test('the landing "try it" box carries the paste through sign-in into the paste box', async ({ page }) => {
  await page.goto('/');
  const box = page.getByLabel('الصق رسالة عرض عقاري');

  // Empty: the browser asks for text and the page stays put.
  await page.getByRole('button', { name: /جرّبها/ }).click();
  await expect(page).toHaveURL(/\/$/);
  expect(await box.evaluate((el: HTMLInputElement) => el.validity.valueMissing)).toBe(true);

  await box.fill(LEAD);
  await page.getByRole('button', { name: /جرّبها/ }).click();
  await expect(page).toHaveURL(/\/login$/);
  await submitCode(page, freshEmail('try'));

  await expect(page.getByRole('heading', { name: 'عرض جديد' })).toBeVisible();
  const paste = page.getByRole('textbox', { name: /الصق رسالة العرض/ });
  await expect(paste).toHaveValue(LEAD);

  // No AI in the test server: the box says so and keeps the text for filling by hand.
  await page.getByRole('button', { name: 'اقرأ الرسالة' }).click();
  await expect(page.getByRole('alert')).toContainText('عبّئ الخانات يدوياً');
  await expect(paste).toHaveValue(LEAD);
});

test('signed-in pages: brand reads AQRGO CRM and the nav names both bots', async ({ page }) => {
  await signIn(page, freshEmail('brand'));
  const order = await page.locator('.topbar .brand bdi').evaluate((b) => {
    const crm = b.querySelector('span')!.getBoundingClientRect();
    return crm.left - b.getBoundingClientRect().left;
  });
  expect(order, 'CRM comes after AQRGO, left to right').toBeGreaterThan(20);
  await expect(page.getByRole('link', { name: 'ربط واتساب وتيليجرام' })).toBeVisible();
});

test('login page links home and to the privacy policy, and the resend link waits', async ({ page }) => {
  await page.goto('/login');
  await expect(page.getByRole('link', { name: 'AQRGO CRM', exact: true })).toHaveAttribute('href', '/');
  await expect(page.getByRole('link', { name: 'سياسة الخصوصية' })).toHaveAttribute('href', '/privacy');

  await page.getByLabel('البريد الإلكتروني').fill(freshEmail('resend'));
  await page.getByRole('button', { name: 'أرسل رمز الدخول' }).click();
  const resend = page.locator('#resend');
  await expect(resend).toBeDisabled();
  await expect(resend).toContainText(/بعد \d+ ث/);
});

test('the platform belt is read once by screen readers', async ({ page }) => {
  await page.goto('/');
  await expect(page.locator('#t2')).toHaveAttribute('aria-hidden', 'true');
  await expect(page.locator('#t1 > .chip')).toHaveCount(9);
  await expect(page.locator('#t1 > .dup')).toHaveAttribute('aria-hidden', 'true');
});

test.describe('a mistyped address', () => {
  test.use({ allowedConsoleErrors: [/status of 404/] });

  test('shows the 404 page in the site look', async ({ page }) => {
    const res = await page.goto('/no-such-page-qa');
    expect(res?.status()).toBe(404);
    await expect(page.getByRole('heading', { name: 'الصفحة غير موجودة' })).toBeVisible();
    await expect(page.locator('.not-found .brand')).toBeVisible();
    await page.getByRole('link', { name: 'الصفحة الرئيسية', exact: true }).click();
    await expect(page).toHaveURL(/\/$/);
  });
});
