# Saudi PDPL in AQRGO

How AQRGO applies Saudi Arabia's Personal Data Protection Law (Royal Decree M/19, with its Implementing Regulation and the Regulation on Personal Data Transfer outside the Kingdom). Agents follow the `pdpl-basics` skill in `.claude/skills/pdpl-basics` (from juribadev/wathba_auditor, MIT). Run its checklist (`references/pdpl-engineering-checklist.md`) before merging any change that reads, writes, exports or deletes personal data, and keep this file and `crates/auth/templates/privacy.html` in step with the code.

This is engineering practice, not legal advice. Statutory questions go to a lawyer.

## Roles

- **Controller** for account data (users, sign-in, devices, chat links): AQRGO. Contact: the privacy email in `auth::web::WebConfig::contact_email` (shown on `/privacy`).
- **Processor** for what users type into rows (buyer, seller and broker names and phones): AQRGO processes it for the user's office, which is the controller.

## Record of processing

| Store (schema.table) | Personal data | Purpose | Lawful basis | Retention | Recipients |
|---|---|---|---|---|---|
| `auth.users`, `auth.sign_in_emails` | email, name, Telegram id, WhatsApp id, sign-in times | account and sign-in | contract | life of account | Google, Apple (sign-in only) |
| `auth.login_codes` | email, code hash | email sign-in, lockout | contract / security | 2 days (`AuthService::cleanup`) | AWS SES (us-east-2) sends the code |
| `auth.sessions`, `auth.telegram_link_tokens`, `auth.app_handoffs` | user id, token hashes | sessions, linking | contract | until expiry (`AuthService::cleanup`) | none |
| `listings.listings` | whatever the user types: client names, phones | the office's table | contract (user is controller of client data) | life of the office | AWS Bedrock (us-east-1) reads pasted text, not stored there |
| `teams.memberships`, `teams.invites` | invitee email, role | offices | contract | invites 30 days after accepted or expired (`TeamsService::cleanup`) | AWS SES sends the invite |
| `sites.sites` | public contact details the user publishes | public agent site | consent (user publishes) | life of account | public internet |
| `push.devices` | push token | new-row notifications | consent (OS prompt) | until unregistered or account deleted | Expo, Apple, Google |
| `telegram.drafts`, `telegram.seen_updates`, `whatsapp.seen_messages`, `jobs.jobs` | message text in drafts and job payloads | bot conversations | contract | 7 days (bot cleanup, jobs housekeeping) | Telegram, Meta |
| Sentry events | user id, office id only (`send_default_pii(false)`, scrubbed) | error reports | legitimate interest | Sentry plan retention | Sentry (US) |
| Database backups | everything above | recovery | legitimate interest | 14 days (`deploy/docker-compose.yml`) | none |

Not collected: national ID / Iqama, health, credit, payment cards, precise location. Collecting any of them needs an explicit review first.

## Transfers outside the Kingdom

The database and backups are on a netcup server outside Saudi Arabia; AWS (Bedrock us-east-1, SES us-east-2), Meta, Telegram, Google, Apple, Expo and Sentry process parts abroad. Each gets only the minimum for its purpose (Bedrock gets the pasted text, SES the address and message, Sentry ids only). The legal basis is the transfer regulation's appropriate safeguards: keep each vendor's data processing terms on file and sign SDAIA's standard contractual clauses where a vendor offers them. Re-assess whenever a vendor, region or data set changes.

## Data subject rights (code paths)

- Access and copy: `GET /account/export.json` (web) and `GET /api/v1/me/export` (apps), built in `crates/app/src/privacy.rs` from each module's public API.
- Correction: `POST /account/name`, and every row is editable.
- Deletion (hard delete, one transaction): `POST /account/delete` (web) and `DELETE /api/v1/me` (apps), `privacy::erase_account`. Rows the person added in another office stay with that office. Backups age out within 14 days.
- Requests by email: answer within 30 days; note who asked, what was done and when.
- The `/privacy` page does not mention complaining to SDAIA (Nasser's choice, 2026-12-19). The right exists in law regardless, so answer every request fully.

## Breach handling

1. Detect: Sentry alerts, uptime checks, server logs.
2. Contain: rotate the affected secrets (GitHub Actions secrets, redeploy), revoke sessions (`DELETE FROM auth.sessions`), close the hole.
3. Notify SDAIA within 72 hours of becoming aware, and affected users without delay when the breach may harm them.
4. Keep evidence: timeline, scope, actions. Never paste raw personal data into the incident notes or alerts.

## Logging rule

Log ids and shapes, never emails, names, phones or message text. The dev mailer prints emails only when SES is off (local development).
