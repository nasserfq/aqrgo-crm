// Places where Dec 2026 test visitors had to guess on the landing page, each
// now answered on the page itself (Nasser's picks 1B 2B 3B 4A 5A 6A 7B 8A).
import { test, expect } from './fixtures';
import { freshEmail, signIn } from './helpers';

const APP_STORE = 'https://apps.apple.com/sa/app/id6835524535';

test('the try box says sign-in comes first, and the login page says the text is kept', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByText('«جرّبها» تفتح صفحة الدخول أول')).toBeVisible();
  await page.getByLabel('الصق رسالة عرض عقاري').fill('فيلا للبيع بالنرجس 360م');
  await page.getByRole('button', { name: /جرّبها/ }).click();
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByText('رسالتك محفوظة، وتلقاها جاهزة بعد الدخول.')).toBeVisible();
});

test('the login page says the same step makes a new free account', async ({ page }) => {
  await page.goto('/login');
  await expect(page.getByText('أول مرة هنا؟ نفس الخطوة تنشئ لك حساباً مجانياً')).toBeVisible();
  // Straight to the login page, nothing was pasted: no "kept" note.
  await expect(page.getByText('رسالتك محفوظة')).toBeHidden();
});

test('the page says starting is free and who sees the listings', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'كم السعر؟' }).click();
  await expect(page.getByText('البدء مجاني، وما نطلب بطاقة دفع.')).toBeVisible();
  await page.getByRole('button', { name: 'مين يشوف عروضي؟' }).click();
  await expect(page.getByText(/^أنت وفريق مكتبك فقط/)).toBeVisible();
  await expect(page.getByText('أنت فقط.')).toHaveCount(0);
});

test('the app banner, the platform belt and the FAQ link to the apps', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('link', { name: /حمّله من App Store/ })).toHaveAttribute('href', APP_STORE);
  await expect(page.locator('#t1 > a.chip', { hasText: 'آيفون' })).toHaveAttribute('href', APP_STORE);
  await page.getByRole('button', { name: 'أقدر أستخدمه من الجوال؟' }).click();
  await expect(page.getByText('ما فيه تطبيق أندرويد للحين')).toBeVisible();
});

test('the bot badge says it is linked after signing up', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByText('بعد التسجيل، اربط بوت واتساب أو تيليجرام')).toBeVisible();
});

test('the office-site card opens a made-up sample site', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('link', { name: 'شوف موقع تجريبي' }).click();
  await expect(page).toHaveURL(/\/sample-site$/);
  await expect(page.getByText('هذا موقع تجريبي')).toBeVisible();
  await expect(page.getByText('حي الملقا').first()).toBeVisible();
  await page.getByRole('link', { name: 'ابدأ مجاناً' }).click();
  await expect(page).toHaveURL(/\/login$/);
});

test('deleting the account ends on a page that says it is gone', async ({ page }) => {
  await signIn(page, freshEmail('gone'));
  await page.goto('/account');
  await page.getByText('حذف الحساب', { exact: true }).click();
  page.once('dialog', (d) => d.accept());
  await page.getByRole('button', { name: 'حذف حسابي نهائياً' }).click();
  await expect(page).toHaveURL(/\/\?deleted=1$/);
  await expect(page.getByRole('status')).toHaveText('انحذف حسابك وكل بياناته نهائياً.');
});
