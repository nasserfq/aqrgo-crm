// Signed-in walk through the live web app. Everything it creates carries a
// QA-TEST tag and is deleted before the test ends (and again on failure).
import fs from 'node:fs';
import type { Page } from '@playwright/test';
import { test, expect } from '../tests/fixtures';
import { expectNoSidewaysScroll } from '../tests/helpers';

const EMAIL = process.env.LIVE_EMAIL ?? '';
const CODE = process.env.LIVE_CODE ?? '';

async function signIn(page: Page) {
  await page.goto('/login');
  await page.getByLabel('البريد الإلكتروني').fill(EMAIL);
  await page.getByRole('button', { name: 'أرسل رمز الدخول' }).click();
  await page.getByLabel('رمز الدخول').fill(CODE);
  await page.getByRole('button', { name: 'دخول', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
}

async function addListing(page: Page, fields: Record<string, string>) {
  await page.getByRole('link', { name: /إضافة عرض/ }).first().click();
  await expect(page.getByRole('heading', { name: 'عرض جديد' })).toBeVisible();
  await expectNoSidewaysScroll(page);
  for (const [label, value] of Object.entries(fields)) await page.getByLabel(label, { exact: true }).fill(value);
  await page.getByRole('button', { name: 'حفظ' }).click();
  await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
}

/** Deletes every listing whose row mentions the tag. */
async function cleanUp(page: Page, tag: string) {
  for (let i = 0; i < 10; i++) {
    await page.goto('/');
    await page.getByLabel('بحث').fill(tag);
    const row = page.locator('#rows tr', { hasText: tag }).first();
    if (!(await row.isVisible({ timeout: 3000 }).catch(() => false))) return;
    await row.click();
    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'حذف العرض' }).click();
    await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
  }
}

test('the live web app works end to end for a signed-in user', async ({ page }, info) => {
  test.skip(!EMAIL || !CODE, 'LIVE_EMAIL / LIVE_CODE not set');
  const tag = `QA-TEST-${info.project.name}-${Date.now().toString(36)}`;
  const step = (name: string) => console.log(`[${info.project.name}] ${name}`);
  try {
    await signIn(page);
    step('PASS sign in');
    await expectNoSidewaysScroll(page);

    // Every nav link is on screen.
    const vw = page.viewportSize()?.width ?? 0;
    for (const name of ['العروض', 'الفريق', /حسابي/]) {
      const box = await page.locator('.topbar nav').getByRole('link', { name }).boundingBox();
      expect(box && box.x >= 0 && box.x + box.width <= vw, `nav link ${name} off screen`).toBeTruthy();
    }
    step('PASS nav links visible');

    await addListing(page, { 'نوع العرض': `أرض للبيع ${tag}`, 'رقم المخطط': '٢٤٥٦', 'الموقع': 'حي الملقا', 'السعر': 'على السوم' });
    await addListing(page, { 'نوع العرض': `فيلا ${tag}`, 'الموقع': 'X'.repeat(150), 'تفاصيل إضافية': 'سطر أول\nسطر ثان' });
    step('PASS add two listings');

    const rows = page.locator('#rows tr');
    await page.getByLabel('بحث').fill(tag);
    await expect(rows).toHaveCount(2);
    await expect(rows.filter({ hasText: 'أرض للبيع' })).toContainText('2456');
    await expectNoSidewaysScroll(page);
    const loc = rows.filter({ hasText: 'فيلا' }).locator('td.loc');
    expect(await loc.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), 'long value spills out of its cell').toBeTruthy();
    step('PASS search, Arabic digits, long value wraps');

    await rows.filter({ hasText: 'أرض للبيع' }).click();
    await expect(page.getByRole('heading', { name: /تعديل العرض/ })).toBeVisible();
    await page.getByLabel('السعر', { exact: true }).fill('1.2 مليون');
    await page.locator('select[name=status]').selectOption({ label: 'محجوز' });
    await page.getByRole('button', { name: 'حفظ' }).click();
    await page.getByLabel('بحث').fill(tag);
    const land = page.locator('#rows tr', { hasText: 'أرض للبيع' });
    await expect(land).toContainText('1.2 مليون');
    await expect(land.locator('.pill')).toHaveText('محجوز');
    step('PASS edit and status change');

    await page.locator('#status-seg').getByLabel('محجوز', { exact: true }).check();
    await expect(rows).toHaveCount(1);
    await page.locator('#status-seg').getByLabel('الكل', { exact: true }).check();
    await expect(rows).toHaveCount(2);
    step('PASS status filter');

    const [download] = await Promise.all([page.waitForEvent('download'), page.getByRole('link', { name: 'تصدير Excel' }).click()]);
    const csv = fs.readFileSync(await download.path(), 'utf8');
    expect(csv).toContain(tag);
    expect(csv).toContain('1.2 مليون');
    step('PASS CSV export');

    for (const [path, heading] of [['/account', 'حسابي'], ['/team', 'الفريق'], ['/site', 'موقعي']] as const) {
      const res = await page.goto(path);
      expect(res?.status(), path).toBeLessThan(400);
      if (path === '/site' && !page.url().endsWith('/site')) { step('INFO /site not offered to this account'); continue; }
      await expect(page.getByRole('heading', { name: heading }).first()).toBeVisible();
      await expectNoSidewaysScroll(page);
      step(`PASS ${path}`);
    }

    await cleanUp(page, tag);
    await page.goto('/');
    await page.getByLabel('بحث').fill(tag);
    await expect(page.locator('#rows tr', { hasText: tag })).toHaveCount(0);
    step('PASS delete both listings');

    await page.getByRole('button', { name: 'خروج' }).click();
    await page.goto('/listings/new');
    await expect(page).toHaveURL(/\/login$/);
    step('PASS sign out, private pages send you to sign in');
  } finally {
    // Leave nothing behind even when a step failed.
    if (!page.url().endsWith('/login')) await cleanUp(page, tag).catch((e) => console.log('cleanup error', e));
  }
});
