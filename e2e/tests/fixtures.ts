// Console guard: every spec imports `test` and `expect` from here, not from
// @playwright/test. A test fails if any page it opened logs a console error,
// throws an uncaught exception, or gets a 5xx response from the app, even
// when every assertion in the test passed.
//
// A test that expects one of these on purpose lists it:
//   test.use({ allowedConsoleErrors: [/status of 422/] });
import { test as base, expect, type BrowserContext, type Page } from '@playwright/test';

type Problem = { kind: 'console' | 'pageerror' | '5xx'; text: string; url: string };

type GuardOptions = {
  /** Console errors and page errors matching one of these are not failures. */
  allowedConsoleErrors: RegExp[];
};

type Guard = { problems: Problem[]; contexts: BrowserContext[] };

type GuardFixtures = {
  /** Opens a page in a fresh, guarded browser context: a second signed-out person. */
  newPerson: () => Promise<Page>;
  _consoleGuard: Guard;
};

function watch(context: BrowserContext, { problems, contexts }: Guard) {
  contexts.push(context);
  const onPage = (page: Page) => {
    page.on('console', (msg) => {
      if (msg.type() === 'error') problems.push({ kind: 'console', text: msg.text(), url: page.url() });
    });
    page.on('pageerror', (err) => {
      problems.push({ kind: 'pageerror', text: `${err.name}: ${err.message}`, url: page.url() });
    });
    page.on('response', (res) => {
      if (res.status() >= 500) {
        problems.push({ kind: '5xx', text: `${res.status()} ${res.request().method()} ${res.url()}`, url: page.url() });
      }
    });
  };
  context.pages().forEach(onPage);
  context.on('page', onPage);
}

export const test = base.extend<GuardOptions & GuardFixtures>({
  allowedConsoleErrors: [[], { option: true }],

  _consoleGuard: [
    async ({ context, allowedConsoleErrors }, use, testInfo) => {
      const guard: Guard = { problems: [], contexts: [] };
      watch(context, guard);
      await use(guard);
      // Checked in this fixture's teardown, not a module-level afterEach: a
      // hook declared in this shared module would attach to only one spec file.
      // A round trip to every open page delivers browser events still in
      // flight, such as an error logged in the test's last step.
      const pages = guard.contexts.flatMap((c) => c.pages());
      await Promise.all(pages.map((p) => p.evaluate(() => 0).catch(() => undefined)));
      // Attach every problem so it shows in the HTML report next to the trace.
      if (guard.problems.length > 0) {
        await testInfo.attach('console-guard.json', {
          body: JSON.stringify(guard.problems, null, 2),
          contentType: 'application/json',
        });
      }
      const failures = guard.problems.filter(
        (p) => p.kind === '5xx' || !allowedConsoleErrors.some((re) => re.test(p.text)),
      );
      const report = failures.map((p) => `  [${p.kind}] ${p.text}  (on ${p.url})`).join('\n');
      expect(failures, `console guard caught ${failures.length} problem(s):\n${report}`).toEqual([]);
    },
    { auto: true },
  ],

  newPerson: async ({ browser, _consoleGuard }, use) => {
    const contexts: BrowserContext[] = [];
    await use(async () => {
      const context = await browser.newContext();
      contexts.push(context);
      watch(context, _consoleGuard);
      return context.newPage();
    });
    await Promise.all(contexts.map((c) => c.close()));
  },
});

export { expect };
