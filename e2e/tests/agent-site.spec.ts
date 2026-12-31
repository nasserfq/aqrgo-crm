// An agent builds their public website (موقعي) and a visitor opens it.
import { test, expect } from './fixtures';
import { freshEmail, signIn, addListing, expectNoSidewaysScroll } from './helpers';

test('an agent publishes a site that shows their available listings, without private details', async ({ page, newPerson }) => {
  await signIn(page, freshEmail('site'));
  await addListing(page, { 'نوع العرض': 'فيلا للبيع', 'الموقع': 'حي الملقا', 'السعر': '1500000', 'بيانات البائع': 'أبو فهد 0500000001' });
  await addListing(page, { 'نوع العرض': 'أرض للبيع', 'الموقع': 'حي حطين', 'السعر': '900000' });

  await page.getByRole('link', { name: 'موقعي' }).click();
  await expect(page.getByRole('heading', { name: 'موقعي' })).toBeVisible();
  await expectNoSidewaysScroll(page);
  const slug = `e2e-${Date.now().toString(36)}${Math.floor(Math.random() * 1e4)}`;
  await page.getByLabel('عنوان الموقع').fill(slug);
  await page.getByLabel('اسم المكتب').fill('مكتب النخبة العقاري');
  await page.getByLabel('رقم رخصة فال').fill('1200012345');
  await page.getByLabel('العبارة الرئيسية').fill('نبيع ونؤجر في شمال الرياض');
  await page.getByLabel('الخدمات').fill('تسويق العقارات\nإدارة الأملاك');
  await page.getByLabel('رقم واتساب').fill('0551234567');
  await page.getByRole('checkbox', { name: /حي حطين/ }).uncheck();
  await page.getByRole('checkbox', { name: 'نشر الموقع ليراه الجميع' }).check();
  await page.getByRole('button', { name: 'حفظ' }).click();
  await expect(page.locator('.ok')).toContainText('موقعك منشور');

  // A visitor who is not signed in.
  const visitor = await newPerson();
  // Old /s/<name> links move to the site's own address, <name>.<domain>.
  await visitor.goto(`/s/${slug}`);
  await expect(visitor).toHaveURL(new RegExp(`^http://${slug}\\.localhost:\\d+/$`));
  await expect(visitor.getByRole('heading', { level: 1 })).toHaveText('نبيع ونؤجر في شمال الرياض');
  await expect(visitor.getByText('إدارة الأملاك')).toBeVisible();
  await expect(visitor.getByRole('heading', { name: 'حي الملقا' })).toBeVisible();
  await expect(visitor.locator('body')).not.toContainText('حي حطين');
  await expect(visitor.locator('body')).not.toContainText('0500000001');
  await expect(visitor.getByRole('link', { name: 'راسلنا على واتساب' })).toHaveAttribute('href', 'https://wa.me/966551234567');
  await expectNoSidewaysScroll(visitor);
});

test('a visitor opens one offer on its own page, and complete offers are in the sitemap', async ({ page, newPerson }) => {
  await signIn(page, freshEmail('offer-page'));
  await addListing(page, { 'نوع العرض': 'أرض للبيع', 'الموقع': 'حي الياسمين', 'المساحة': '625 م²', 'السعر': '2,450,000 ريال', 'بيانات البائع': 'أبو خالد 0500000009' });

  await page.getByRole('link', { name: 'موقعي' }).click();
  const slug = `e2e-${Date.now().toString(36)}${Math.floor(Math.random() * 1e4)}`;
  await page.getByLabel('عنوان الموقع').fill(slug);
  await page.getByLabel('اسم المكتب').fill('مكتب الياسمين');
  await page.getByLabel('رقم رخصة فال').fill('1200012345');
  await page.getByLabel('رقم واتساب').fill('0551234567');
  await page.getByRole('checkbox', { name: 'نشر الموقع ليراه الجميع' }).check();
  await page.getByRole('button', { name: 'حفظ' }).click();
  await expect(page.locator('.ok')).toContainText('موقعك منشور');

  const visitor = await newPerson();
  await visitor.goto(`/s/${slug}`);
  await visitor.getByRole('link', { name: 'حي الياسمين' }).click();
  await expect(visitor).toHaveURL(/\/listing\/1$/);
  await expect(visitor.getByRole('heading', { level: 1 })).toHaveText('أرض للبيع في حي الياسمين، 625 م²');
  await expect(visitor.locator('meta[name="robots"]')).toHaveAttribute('content', 'index, follow');
  await expect(visitor.getByRole('link', { name: 'اسأل عن هذا العرض' })).toHaveAttribute('href', /^https:\/\/wa\.me\/966551234567\?text=/);
  await expect(visitor.locator('body')).not.toContainText('0500000009');
  await expectNoSidewaysScroll(visitor);

  // Node can't resolve <name>.localhost, so the browser fetches the sitemap.
  const sitemap = await visitor.evaluate(async () => {
    const res = await fetch('/sitemap.xml');
    return { ok: res.ok, body: await res.text() };
  });
  expect(sitemap.ok).toBe(true);
  expect(sitemap.body).toContain('/listing/1</loc>');
});
