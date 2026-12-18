# Load test

`load.js` is a [k6](https://k6.io) script that ramps up people who open their
table, search it, read rows through the app API and add a row, plus visitors
on the landing page. It fails if over 1% of requests fail or a page's p95 is
slower than its threshold (table 800 ms, the rest 300 to 500 ms).

`seed.ts` signs people in through the real email-code API (codes are read from
the server log, as in `e2e/`) and gives each 300 rows. It writes `tokens.json`
for k6.

**CI:** Actions → *Load test* → Run workflow (choose the peak and how long to
hold it). It runs the release build against a fresh Postgres on the runner and
never touches aqrgo.com. The run's summary shows p95 per page; `server.log`
and `summary.json` are kept as an artifact.

**Locally** (Postgres running, release build done):

```sh
cd loadtest
PORT=8099 PUBLIC_URL=http://localhost:8099 DATABASE_URL=postgres://... \
  GOOGLE_CLIENT_ID=x GOOGLE_CLIENT_SECRET=y ../target/release/aqrgo-crm > server.log 2>&1 &
node seed.ts
K6_NO_USAGE_REPORT=true k6 run -e PEAK=200 -e HOLD=2m load.js
```

Don't point it at production: it creates accounts and rows, and the sign-in
limits there would stop it anyway.

Results are from one CI runner with k6 on the same machine, so they show
regressions and rough headroom, not the exact capacity of the server (which
also runs other apps).
