// Saudi PDPL rights from the account page: correct your name, download
// your data, delete your account. The policy says AQRGO complies.
import { test, expect } from './fixtures';
import { freshEmail, signIn, addListing, expectNoSidewaysScroll } from './helpers';

test('the privacy policy states PDPL compliance and the landing page links it', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('link', { name: 'متوافق مع نظام حماية البيانات الشخصية (PDPL)' }).click();
  await expect(page).toHaveURL(/\/privacy#pdpl$/);
  await expect(page.locator('#pdpl')).toContainText('متوافق مع نظام حماية البيانات الشخصية');
  await expect(page.getByRole('heading', { name: 'حقوقك' })).toBeVisible();
  await expectNoSidewaysScroll(page);
});

test('the privacy policy covers cookies and data destruction and links the terms of use', async ({ page }) => {
  await page.goto('/privacy');
  await expect(page.getByRole('heading', { name: 'ملفات تعريف الارتباط (الكوكيز)' })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'إتلاف البيانات' })).toBeVisible();
  await page.getByRole('link', { name: 'شروط الاستخدام' }).click();
  await expect(page).toHaveURL(/\/terms$/);
  await expect(page.getByRole('heading', { name: 'الاسترجاع والاستبدال' })).toBeVisible();
  await expectNoSidewaysScroll(page);
});

test('a person corrects their name, downloads their data, then deletes the account', async ({ page }) => {
  const email = freshEmail('pdpl');
  await signIn(page, email);
  await addListing(page, { 'نوع العرض': 'أرض للبيع', 'الموقع': 'حي النرجس', 'بيانات البائع': 'أبو سعد 0500000002' });

  await page.goto('/account');
  await expectNoSidewaysScroll(page);
  await page.getByLabel('اسمك كما يظهر في الحساب').fill('ناصر الاختبار');
  await page.getByRole('button', { name: 'حفظ الاسم' }).click();
  await expect(page.getByLabel('اسمك كما يظهر في الحساب')).toHaveValue('ناصر الاختبار');

  const download = page.waitForEvent('download');
  await page.getByRole('link', { name: 'تنزيل بياناتي' }).click();
  const file = await download;
  expect(file.suggestedFilename()).toBe('aqrgo-my-data.json');
  const exported = await page.request.get('/account/export.json');
  const data = await exported.json();
  expect(data.account.email).toBe(email);
  expect(data.account.name).toBe('ناصر الاختبار');
  expect(JSON.stringify(data.listings)).toContain('حي النرجس');

  await page.getByText('حذف الحساب', { exact: true }).click();
  page.once('dialog', (d) => d.accept());
  await page.getByRole('button', { name: 'حذف حسابي نهائياً' }).click();
  await expect(page).toHaveURL(/\/\?deleted=1$/);
  await page.goto('/account');
  await expect(page).toHaveURL(/\/login$/);
});
