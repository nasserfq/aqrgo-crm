// What search engines and AI assistants read: the front page's meta, share
// card and structured data, plus robots.txt, sitemap.xml and llms.txt.
import { test, expect } from './fixtures';

test('the front page describes itself to search engines and share previews', async ({ page }) => {
  await page.goto('/');
  await expect(page).toHaveTitle(/دفتر عروضك العقارية/);
  await expect(page.locator('meta[name="description"]')).toHaveAttribute('content', /دفتر عروضك العقارية/);
  await expect(page.locator('link[rel="canonical"]')).toHaveAttribute('href', /\/$/);
  const og = await page.locator('meta[property="og:image"]').getAttribute('content');
  expect(og).toMatch(/\/static\/og\.png$/);
  const img = await page.request.get(new URL(og!).pathname);
  expect(img.status()).toBe(200);
  expect(img.headers()['content-type']).toBe('image/png');

  const ld = JSON.parse((await page.locator('script[type="application/ld+json"]').textContent()) ?? '');
  const types = ld['@graph'].map((n: { '@type': string }) => n['@type']);
  expect(types).toEqual(['Organization', 'WebSite', 'SoftwareApplication', 'FAQPage']);
  // Every question in the data is on the page, and opens.
  const faq = ld['@graph'][3].mainEntity as { name: string }[];
  await expect(page.locator('.lfaq .q')).toHaveCount(faq.length);
  const first = page.getByRole('button', { name: faq[0].name });
  await first.scrollIntoViewIfNeeded();
  await first.click();
  await expect(first).toHaveAttribute('aria-expanded', 'true');
});

test('crawl files are served and private pages say noindex', async ({ page }) => {
  const robots = await page.request.get('/robots.txt');
  expect(robots.status()).toBe(200);
  const text = await robots.text();
  expect(text).toContain('User-agent: GPTBot');
  expect(text).toContain('/sitemap.xml');

  const sitemap = await page.request.get('/sitemap.xml');
  expect(await sitemap.text()).toContain('/privacy</loc>');
  const llms = await page.request.get('/llms.txt');
  expect(await llms.text()).toContain('# AQRGO');

  const home = await page.request.get('/');
  expect(home.headers()['x-robots-tag']).toBeUndefined();
  const login = await page.request.get('/login');
  expect(login.headers()['x-robots-tag']).toBe('noindex');
});
