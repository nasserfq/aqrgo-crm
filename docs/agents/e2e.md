# Browser QA: e2e tests, console guard, fix loop

The `e2e/` suite (Playwright, TypeScript) starts the real `aqrgo-crm` binary
against an empty Postgres and drives it in Chromium at desktop and phone
sizes. CI runs it on every PR (job `e2e` in `.github/workflows/deploy.yml`);
a red `e2e` blocks the merge and the deploy.

## Parts

| Part | Where | What it does |
|---|---|---|
| Specs | `e2e/tests/*.spec.ts` | Sign-in by email code, listings table, add/search/filter/edit/export/delete, privacy between users, agent sites, teams (invite, join, switch office). |
| Console guard | `e2e/tests/fixtures.ts` | Fails any test whose pages log a console error, throw an uncaught exception, or get a 5xx. Every spec imports `test`/`expect` from `./fixtures`, never from `@playwright/test`. |
| Guard self-test | `e2e/tests/console-guard.spec.ts` | Proves the guard fails tests (`test.fail()` cases). |
| Playwright MCP | `.mcp.json` | Official `@playwright/mcp` server, so a Claude session can open the running app in Chromium, click around, read the console and take snapshots. |

## Running it

```bash
cargo build -p app
cd e2e && npm ci && npx playwright install chromium
DATABASE_URL=postgres://postgres:postgres@localhost:5432/e2e npx playwright test
npx playwright test teams --project=desktop      # one file, one size
npm run typecheck                                # tsc --noEmit
```

Rebuild the binary (`cargo build -p app`) after every Rust or template change:
the tests run whatever is in `target/debug/aqrgo-crm`. In a cloud container
where Chromium is pre-installed but at another revision, set
`PW_CHROMIUM_PATH` to its `chrome` binary.

Sign-in codes and invite links are read from `e2e/server.log` (with no AWS
keys the mailer prints emails to the log). Use `freshEmail()` for every
person so tests never share data.

## Fix-until-green loop (for agents)

1. Run the suite (or the failing file). Note each failure's file, project and message.
2. Read the evidence before touching code, in this order:
   - the error and the `console guard caught …` list in the output;
   - `test-results/<test>/error-context.md` (page snapshot at the failure);
   - the trace: `npx playwright show-trace test-results/<test>/trace.zip`
     (in CI: download the `e2e-report` artifact from the failed run);
   - `e2e/server.log` for the server side of a 5xx.
3. Decide whether the app or the test is wrong. Fix the app when it is the app.
   A test may change only when its expectation was wrong (say why in the commit).
4. Rebuild if Rust changed, then re-run **only the failing tests**
   (`npx playwright test <file> -g "<title>"`) until they pass.
5. Run the whole suite once at the end, then `cargo fmt`, `cargo clippy`, `cargo test` as usual.
6. Stop and report after 5 rounds on the same failure instead of looping.

Never make a test green by:
- adding `test.skip`, `test.fixme`, `test.fail` (outside the guard self-test), `.only`, or retries;
- widening `allowedConsoleErrors` to hide a real error. Allow an error only when the
  app is right to produce it (e.g. a form re-rendered with 422), with a comment saying so.
  A 5xx is never allowed;
- raising timeouts to cover a slow or racing page.

## Using the Playwright MCP

The `playwright` server in `.mcp.json` runs `@playwright/mcp` with Chromium in
an isolated in-memory profile. Start the app first (see above, or
`PORT=8099 PUBLIC_URL=http://localhost:8099 DATABASE_URL=… GOOGLE_CLIENT_ID=x GOOGLE_CLIENT_SECRET=y target/debug/aqrgo-crm`),
then use `browser_navigate`, `browser_snapshot`, `browser_click`,
`browser_console_messages`. Useful to reproduce a failure by hand or to write a
new spec. Turn what you found into a spec; the MCP session itself is not a test.

- Headless (cloud container): `PLAYWRIGHT_MCP_HEADLESS=1`.
- If its Chromium is missing: `npx playwright install chromium`, or point
  `PLAYWRIGHT_MCP_EXECUTABLE_PATH` at an installed one.
- Snapshots and screenshots go to `.playwright-mcp/` (git-ignored).
