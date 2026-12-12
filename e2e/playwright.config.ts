// Starts the real app binary against a real Postgres and drives it in Chromium.
// Needs DATABASE_URL (an empty database is fine; migrations run on start).
// APP_BIN defaults to the debug build: `cargo build -p app` first.
import path from 'node:path';
import { defineConfig, devices } from '@playwright/test';

const PORT = process.env.E2E_PORT || '8099';
const BIN = process.env.APP_BIN || path.join(__dirname, '..', 'target', 'debug', 'aqrgo-crm');
const LOG = path.join(__dirname, 'server.log');
process.env.E2E_SERVER_LOG = LOG;

export default defineConfig({
  testDir: './tests',
  fullyParallel: false,
  workers: 1,
  // No retries: a flaky test is a bug to fix, not to hide.
  retries: 0,
  forbidOnly: !!process.env.CI,
  reporter: [['list'], ['html', { open: 'never', outputFolder: 'report' }]],
  use: {
    baseURL: `http://localhost:${PORT}`,
    // A trace of every failure, for the fix loop in docs/agents/e2e.md:
    // npx playwright show-trace test-results/<test>/trace.zip
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    locale: 'ar-SA',
    // Lets a local run use an already installed Chromium (e.g. PW_CHROMIUM_PATH=/opt/pw-browsers/...).
    launchOptions: process.env.PW_CHROMIUM_PATH ? { executablePath: process.env.PW_CHROMIUM_PATH } : {},
  },
  projects: [
    { name: 'desktop', use: { ...devices['Desktop Chrome'], viewport: { width: 1366, height: 860 } } },
    { name: 'phone', use: { ...devices['Pixel 7'] } },
  ],
  webServer: {
    // Emails go to the log when AWS is not configured; tests read sign-in codes from it.
    command: `"${BIN}" > "${LOG}" 2>&1`,
    url: `http://localhost:${PORT}/healthz`,
    reuseExistingServer: false,
    timeout: 60_000,
    env: {
      PORT,
      PUBLIC_URL: `http://localhost:${PORT}`,
      DATABASE_URL: process.env.DATABASE_URL || '',
      GOOGLE_CLIENT_ID: 'e2e-client',
      GOOGLE_CLIENT_SECRET: 'e2e-secret',
      RUST_LOG: 'info',
    },
  },
});
