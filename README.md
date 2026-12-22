# AQRGO CRM

Arabic, right-to-left real estate CRM. Each user keeps their own property table (the office's Word table, plus بيانات الوسيط, اليوم والتاريخ and الحالة), and can add rows from the website or by sending a message to the Telegram bot or the WhatsApp number, where Amazon Bedrock reads the message and fills in the columns for the user to confirm.

See [docs/spec.md](docs/spec.md) for what was agreed.

## Layout (modular monolith)

| Crate | Owns | Does |
|---|---|---|
| `listings` | schema `listings` | Property rows, search, Excel export, table pages |
| `auth` | schema `auth` | Google sign-in, 6-digit email codes, sessions, Telegram and WhatsApp linking |
| `telegram` | schema `telegram` | Bot conversation (shared by both chat apps), drafts, Telegram webhook |
| `whatsapp` | schema `whatsapp` | WhatsApp Cloud API webhook (signed), replies as buttons and lists |
| `ai` | — | Amazon Bedrock lead extraction, plus optional TypeSafe Jev judgments (is it a lead, الحالة) |
| `sites` | schema `sites` | Each user's public one-page website (موقعي): company profile, Fal licence, contact buttons and their available listings |
| `seo` | — | robots.txt (search and AI crawlers allowed), sitemap.xml, llms.txt, share image, JSON-LD, `noindex` on private pages |
| `jobs` | schema `jobs` | Postgres job queue + worker |
| `mailer` | — | Sends email via AWS SES from a job |
| `common` | — | Shared types, Hijri dates, Arabic digits, layout |
| `app` | — | Config and wiring (the binary) |

Modules call each other only through their public APIs. Each runs its own migrations in its own Postgres schema at startup.

## Apps

- `mobile/`: iPhone and Android app (Expo). See [mobile/README.md](mobile/README.md).
- `desktop/`: Mac, Windows and Linux app (Rust, Tauri) showing aqrgo.com. See [desktop/README.md](desktop/README.md).

## Run locally

```bash
docker run -d --name crm-db -e POSTGRES_PASSWORD=postgres -p 5433:5432 postgres:17-alpine
DATABASE_URL=postgres://postgres:postgres@localhost:5433/postgres cargo run -p app
# open http://localhost:8080 — without AWS settings the login code is printed in the log
```

Tests need a Postgres where the user can create databases:

```bash
TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5433/postgres cargo test --workspace
```

End-to-end tests (Playwright, TypeScript) drive the real app in Chromium at desktop and phone sizes (sign-in, add/search/filter/edit/export/delete, privacy between users, agent sites, teams). Any browser console error, page error or 5xx fails a test. They need an empty database and run in CI on every PR and before every deploy. Details and the agent fix loop: `docs/agents/e2e.md`.

```bash
cargo build -p app
cd e2e && npm ci && npx playwright install chromium
DATABASE_URL=postgres://postgres:postgres@localhost:5433/e2e npx playwright test
```

## Deploy (GitHub Actions → your server)

Every push to `main` runs the tests, builds the Docker image on GitHub, pushes it to GitHub's container registry, then connects to the server over SSH and restarts it. Nothing is compiled on the server.

**One-time server setup** (any Linux server with Docker):

1. Point `aqrgo.com` (A record) and `www.aqrgo.com` at the server's IP. Open ports 80 and 443. HTTPS comes from the server's existing kamal-proxy.
2. `sudo mkdir -p /opt/aqrgo-crm && sudo chown $USER /opt/aqrgo-crm`
3. The first deploy creates `/opt/aqrgo-crm/.env` from `deploy/.env.example` with a generated database password and webhook secret. Keys kept as GitHub secrets (AWS, Telegram, Google, WhatsApp) are written into it on every deploy.

**GitHub repository settings → Secrets and variables → Actions:**

| Secret | Value |
|---|---|
| `SSH_HOST` | Server IP or hostname |
| `SSH_USER` | User that can run `docker` |
| `SSH_KEY` | Private SSH key for that user |
| `SSH_PORT` | Optional, default 22 |
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | AWS user for SES email. Each deploy writes them into the server `.env` |
| `TELEGRAM_BOT_TOKEN` | Token from @BotFather |
| `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | Optional Google sign-in |
| `TYPESAFE_API_KEY` | Optional TypeSafe Jev key: skips messages that aren't leads and reads الحالة from the message |
| `AWS_BEARER_TOKEN_BEDROCK` | Optional Bedrock API key. Each deploy writes it into the server `.env` |
| `SENTRY_DSN` | Optional Sentry project DSN for error reports. Each deploy writes it into the server `.env` |

Optional variable `DEPLOY_DIR` (default `/opt/aqrgo-crm`). Create an environment called `production` if you want to approve each deploy.

Only `main` deploys: the build and deploy jobs skip every other branch, even on a manual run. Because a branch could edit that check in its own copy of the workflow, also lock the `production` environment to `main`: repository **Settings → Environments → production → Deployment branches and tags → Selected branches and tags → add `main`**. Then production secrets are never handed to any other branch.

Daily database backups are written to `$DEPLOY_DIR/backups` readable by root only (folder `700`, files `600`), since the server is shared with other apps.

**Settings in `.env`:**

- **AWS**: an IAM user with `ses:SendEmail` and `bedrock:InvokeModel`. Instead of giving that user Bedrock access, you can paste a Bedrock API key into `AWS_BEARER_TOKEN_BEDROCK`. Its region must match `AWS_REGION`. If SES is in another region, set `SES_REGION` (for example `us-east-2`). In SES, verify the `aqrgo.com` domain (it gives you DNS records) and request production access. In Bedrock, enable access to the Amazon Nova model in your region.
- **Google sign-in** (optional): Google Cloud Console → APIs & Services → Credentials → OAuth client (Web). Redirect URI: `https://aqrgo.com/auth/google/callback`.
- **Telegram**: create a bot with @BotFather, paste the token, and set `TELEGRAM_WEBHOOK_SECRET` to a random string. The app registers its webhook on startup.
- **WhatsApp**: Meta WhatsApp Cloud API, direct. Step by step in [`docs/whatsapp-setup.md`](docs/whatsapp-setup.md).
- **Sentry** (optional): create a Rust project on sentry.io and save its DSN as the `SENTRY_DSN` secret. Panics and error logs are reported, warnings ride along as breadcrumbs, and each issue is tagged with the deployed commit. Info logs, cookies, IP addresses and query strings are never sent. Every CRM page also loads `/telemetry.js`, the Sentry browser SDK set up with the same DSN, so JavaScript errors in the browser land in the same project (empty while `SENTRY_DSN` is unset). Alerts, the uptime check and the morning digest are set up in Sentry itself (project `highland-tech/aqrgo`).

**Agent websites** (موقعي): every user can publish a one-page site at `https://<name>.aqrgo.com` (old `aqrgo.com/s/<name>` links redirect there). It shows only available listings and never buyer, seller, broker, plot number, income or notes. DNS is a wildcard `*.aqrgo.com` A record on Cloudflare, **proxied**, with a configuration rule setting SSL to Flexible for those hosts: Cloudflare serves HTTPS and reaches the server over HTTP, where a catch-all kamal-proxy service `aqrgo-sites` sends them to the app. (The server's kamal-proxy is too old for `--tls-on-demand-url`; once it is upgraded, `/sites/tls-check?host=` is ready to approve per-site certificates and custom domains.)

Backups: a daily `pg_dump` lands in `/opt/aqrgo-crm/backups` (14 days kept). Copy them off the server too.
