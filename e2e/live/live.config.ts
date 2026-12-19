// Smoke test of the LIVE site (https://aqrgo.com), signed in with the App
// Store review account. Run by .github/workflows/live-check.yml, never on PRs.
// Needs LIVE_EMAIL and LIVE_CODE (the review login; never printed).
import { defineConfig, devices } from '@playwright/test';

export default defineConfig({
  testDir: '.',
  workers: 1,
  retries: 0,
  reporter: [['list']],
  use: {
    baseURL: process.env.LIVE_URL || 'https://aqrgo.com',
    locale: 'ar-SA',
    trace: 'off',
    screenshot: 'off',
  },
  projects: [
    { name: 'desktop', use: { ...devices['Desktop Chrome'], viewport: { width: 1366, height: 860 } } },
    { name: 'phone', use: { ...devices['Pixel 7'] } },
    { name: 'iphone-se', use: { ...devices['iPhone SE'], defaultBrowserType: 'chromium' } },
  ],
});
