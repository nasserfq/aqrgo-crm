import fs from 'node:fs';
import { expect, type Page } from '@playwright/test';

/** A fresh address per test, so tests never share data or hit the code rate limit. */
export function freshEmail(tag: string): string {
  return `e2e-${tag}-${Date.now()}-${Math.floor(Math.random() * 1e6)}@example.com`;
}

function serverLog(): string {
  const log = process.env.E2E_SERVER_LOG;
  if (!log) throw new Error('E2E_SERVER_LOG is not set (run through playwright.config.ts)');
  return log;
}

/** Waits for the sign-in code the app logged for this address. */
export async function codeFor(email: string): Promise<string> {
  const log = serverLog();
  for (let i = 0; i < 50; i++) {
    const text = fs.readFileSync(log, 'utf8');
    const at = text.lastIndexOf(email);
    const m = at >= 0 && text.slice(at).match(/sign-in code is (\d{6})/);
    if (m) return m[1];
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`no sign-in code logged for ${email}`);
}

/** Signs in through the email-code form and lands on the table. */
export async function signIn(page: Page, email: string): Promise<void> {
  await page.goto('/login');
  await submitCode(page, email);
  await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
}

/** Fills the email-code form on the current login page; where it lands is up to the caller. */
export async function submitCode(page: Page, email: string): Promise<void> {
  await page.getByLabel('البريد الإلكتروني').fill(email);
  await page.getByRole('button', { name: 'أرسل رمز الدخول' }).click();
  await expect(page.getByText('أرسلنا رمزاً من 6 أرقام')).toBeVisible();
  await page.getByLabel('رمز الدخول').fill(await codeFor(email));
  await page.getByRole('button', { name: 'دخول', exact: true }).click();
}

/** Fills the new-listing form by field label and saves it. */
export async function addListing(page: Page, fields: Record<string, string>, status?: string): Promise<void> {
  await page.getByRole('link', { name: /إضافة عرض/ }).first().click();
  await expect(page.getByRole('heading', { name: 'عرض جديد' })).toBeVisible();
  for (const [label, value] of Object.entries(fields)) {
    await page.getByLabel(label, { exact: true }).fill(value);
  }
  if (status) await page.locator('select[name=status]').selectOption({ label: status });
  await page.getByRole('button', { name: 'حفظ' }).click();
  await expect(page.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
}

/** The page must never scroll sideways (the table scrolls inside its own box). */
export async function expectNoSidewaysScroll(page: Page): Promise<void> {
  const [client, scroll] = await page.evaluate(() => [document.documentElement.clientWidth, document.documentElement.scrollWidth]);
  expect(scroll, 'page is wider than the screen').toBeLessThanOrEqual(client);
}

/** Waits for the team invite link the app logged for this address (emails go to the log in tests). */
export async function inviteLinkFor(email: string): Promise<string> {
  for (let i = 0; i < 50; i++) {
    const text = fs.readFileSync(serverLog(), 'utf8');
    const at = text.lastIndexOf(email);
    const m = at >= 0 && text.slice(at).match(/https?:\/\/[^\s"\\]+\/join\/[A-Za-z0-9]+/);
    if (m) return m[0];
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`no invite link logged for ${email}`);
}
