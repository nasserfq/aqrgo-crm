// "Use it like somebody who wants to break it" (Dec 2026): double presses,
// Back and Save again, two tabs on one row, going offline halfway, a whole
// novel pasted into a field, broken links. Each test is a break that was
// found by hand and fixed; none of them may come back.
import { test, expect } from './fixtures';
import { freshEmail, signIn, expectNoSidewaysScroll } from './helpers';
import type { Page } from '@playwright/test';

const rows = (page: Page) => page.locator('.listings tbody tr:not(.empty):not(.more)');

async function openNewForm(page: Page, offer: string) {
  await page.goto('/listings/new');
  await page.getByLabel('نوع العرض', { exact: true }).fill(offer);
}

async function openFirstRow(page: Page) {
  await page.goto('/');
  await rows(page).first().click();
  await expect(page.getByRole('heading', { name: /تعديل العرض رقم/ })).toBeVisible();
}

test('pressing Save twice, then Back and Save again, still makes one row', async ({ page }) => {
  await signIn(page, freshEmail('twice'));
  await openNewForm(page, 'أرض للبيع');
  await page.getByRole('button', { name: 'حفظ' }).dblclick();
  await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
  await expect(rows(page)).toHaveCount(1);

  // Back brings the filled form back; saving it again must not add a twin.
  await page.goBack();
  await expect(page.getByLabel('نوع العرض', { exact: true })).toHaveValue('أرض للبيع');
  await page.getByRole('button', { name: 'حفظ' }).click();
  await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
  await expect(rows(page)).toHaveCount(1);
});

test.describe('one row open in two tabs', () => {
  // The browser logs the 409 itself; the app is right to send it.
  test.use({ allowedConsoleErrors: [/status of 409/] });

  test('the stale tab is stopped, keeps its text, and can save on purpose', async ({ page, context }) => {
    await signIn(page, freshEmail('tabs'));
    await openNewForm(page, 'فيلا للبيع');
    await page.getByRole('button', { name: 'حفظ' }).click();
    await openFirstRow(page);
    const tabB = await context.newPage();
    await tabB.goto(page.url());

    await page.getByLabel('السعر', { exact: true }).fill('1100000');
    await page.getByRole('button', { name: 'حفظ' }).click();
    await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();

    await tabB.getByLabel('السعر', { exact: true }).fill('2200000');
    await tabB.getByRole('button', { name: 'حفظ' }).click();
    await expect(tabB.getByRole('alert')).toContainText('تغيّر هذا العرض');
    await expect(tabB.getByLabel('السعر', { exact: true })).toHaveValue('2200000');
    await expect(tabB.locator('.saved-now')).toContainText('1100000');

    // Pressing Save again means "mine wins".
    await tabB.getByRole('button', { name: 'حفظ' }).click();
    await expect(tabB.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
    await expect(rows(tabB).first()).toContainText('2200000');
  });

  test('saving a row another tab deleted keeps the text and offers to add it again', async ({ page, context }) => {
    await signIn(page, freshEmail('gone'));
    await openNewForm(page, 'شقة للإيجار');
    await page.getByRole('button', { name: 'حفظ' }).click();
    await openFirstRow(page);
    const tabB = await context.newPage();
    await tabB.goto(page.url());

    page.once('dialog', (d) => d.accept());
    await page.getByRole('button', { name: 'حذف العرض' }).click();
    await expect(rows(page)).toHaveCount(0);

    await tabB.getByLabel('الموقع', { exact: true }).fill('حي الملقا');
    await tabB.getByRole('button', { name: 'حفظ' }).click();
    await expect(tabB.getByRole('alert')).toContainText('حُذف هذا العرض');
    await expect(tabB.getByLabel('الموقع', { exact: true })).toHaveValue('حي الملقا');
    await tabB.getByRole('button', { name: 'حفظ' }).click();
    await expect(rows(tabB)).toHaveCount(1);
    await expect(rows(tabB).first()).toContainText('حي الملقا');
  });
});

test('a whole novel pasted into a field is cut at the field limit and the table stays usable', async ({ page }) => {
  await signIn(page, freshEmail('novel'));
  await openNewForm(page, 'عمارة للبيع');
  const novel = 'كان يا ما كان في قديم الزمان '.repeat(20000);
  const details = page.getByLabel('تفاصيل إضافية', { exact: true });
  // A real paste honours maxlength, like typing does.
  await details.focus();
  await page.evaluate((t) => document.execCommand('insertText', false, t), novel);
  const kept = await details.inputValue();
  expect(kept.length).toBeGreaterThan(1000);
  expect(kept.length).toBeLessThanOrEqual(4000);
  await page.getByRole('button', { name: 'حفظ' }).click();
  await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
  await expect(rows(page)).toHaveCount(1);
  await expectNoSidewaysScroll(page);
});

test.describe('going offline halfway', () => {
  // Offline, Chromium logs the failed request and htmx logs its own
  // htmx:sendError / htmx:afterRequest; the page is right to try.
  test.use({ allowedConsoleErrors: [/ERR_INTERNET_DISCONNECTED/, /^htmx:(sendError|afterRequest)$/] });

  test('Save offline keeps the form and says why; back online it saves once', async ({ page, context }) => {
    await signIn(page, freshEmail('offline'));
    await openNewForm(page, 'محل للإيجار');
    await context.setOffline(true);
    await page.getByRole('button', { name: 'حفظ' }).click();
    await expect(page.locator('.net-note')).toContainText('لا يوجد اتصال');
    await expect(page.getByLabel('نوع العرض', { exact: true })).toHaveValue('محل للإيجار');

    await context.setOffline(false);
    await page.getByRole('button', { name: 'حفظ' }).click();
    await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
    await expect(rows(page)).toHaveCount(1);
  });

  test('live search offline says so instead of doing nothing', async ({ page, context }) => {
    await signIn(page, freshEmail('offsearch'));
    await context.setOffline(true);
    await page.getByRole('searchbox').fill('الملقا');
    await expect(page.locator('.net-note')).toContainText('لا يوجد اتصال');
    await context.setOffline(false);
    await page.getByRole('searchbox').fill('النرجس');
    await expect(page.locator('.net-note')).toBeHidden();
  });
});

test.describe('a broken link', () => {
  // The browser logs the 4xx itself; the app is right to send it.
  test.use({ allowedConsoleErrors: [/status of 40[045]/] });

  test('to a row or a team action gets an Arabic page, never parser text', async ({ page }) => {
    await signIn(page, freshEmail('badlink'));
    for (const url of ['/listings/abc', '/listings/99999999999999999999', '/team/members/abc/remove']) {
      const res = await page.goto(url);
      expect(res?.status(), url).toBeGreaterThanOrEqual(400);
      await expect(page.locator('html')).toHaveAttribute('dir', 'rtl');
      await expect(page.locator('body')).not.toContainText(/Cannot parse|Invalid URL|Method Not Allowed/);
      await expect(page.getByRole('link', { name: 'الصفحة الرئيسية' })).toBeVisible();
    }
    // A broken page number in the table's address just shows the table.
    const res = await page.goto('/?offset=abc');
    expect(res?.status()).toBe(200);
    await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
  });
});

test('a page animation cut short by a fast tap is not reported as a page error', async ({ page }) => {
  await page.goto('/login');
  // What Chromium throws when a new navigation lands while the page is still
  // sliding in (seen with double taps and quick Back). Real errors still fail.
  await page.evaluate(() => {
    void Promise.reject(new DOMException('Transition was aborted because of invalid state. Page already revealed', 'InvalidStateError'));
  });
  await page.waitForTimeout(100);
});
