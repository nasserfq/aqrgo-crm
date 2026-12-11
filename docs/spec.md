# AQRGO CRM: spec

Agreed with Nasser on 2026-11-13 (project thread "Build real estate CRM with Telegram leads").

## Goal

A simple Arabic, right-to-left real estate CRM that reproduces the office's Word table, where leads can be added from a Telegram bot.

## Table (one row = one property)

Columns, right to left, in this order (from the Word table), plus the columns requested afterwards on WhatsApp:

م · نوع العرض · رقم المخطط · رقم القطعة · المساحة · الواجهات والشوارع · الموقع · السعر · بيانات المشتري · بيانات البائع · بيانات الوسيط · اليوم والتاريخ · الحالة

- م is each user's own running number (1, 2, 3…), shown in Arabic-Indic digits like the Word table.
- الحالة: متاح / محجوز / مباع. The buyer is filled in later.
- نوع العرض: quick choices plus free text.
- اليوم والتاريخ: weekday + Hijri (Umm al-Qura) + Gregorian, defaults to today (Riyadh time), editable.
- Search across all columns (Arabic or Western digits), filter by status, export to Excel (CSV), print in landscape like the Word page.

## Users and sign-in

- Anyone can sign up. Optional `ALLOWED_EMAILS` restricts sign-up.
- Sign in with Google, or with a 6-digit code sent by email. Codes expire after 10 minutes, are single use, lock after 5 wrong tries, max 5 requests per hour per email.
- Emails go through AWS SES, sent by a background job.

## Teams (offices)

Agreed with Nasser on 2026-12-11.

- Every person owns an office (its id is their user id), so a solo account is a one-person office and nothing changes for it.
- Two roles: مالك المكتب (owner) and وسيط (agent). The owner invites agents by email from `/team` (SES, link valid 7 days, at most 20 waiting), removes them, edits every row and runs the office website. No seat limit or billing yet.
- Agents see the whole office table and add rows from the web, the app, Telegram and WhatsApp; they edit or delete only rows they added. Every row remembers who added it (`added_by`, with their name kept on the row).
- One office at a time: an agent leaves before joining another office, and an owner whose office has agents can't join one. An agent's own office keeps its earlier rows while they are away and they return to it when they leave or are removed; rows they added stay with the office.
- Telegram and WhatsApp stay linked per person; their leads go into the office they work in, and the push goes to their own phones.
- Row numbers (م) run per office. The website (موقعي) is one per office, owned by the owner.
- An owner deletes their account only after removing their agents.

## Telegram

- Each user links exactly one Telegram account (one-time deep link from the account page).
- Free text (or a forwarded WhatsApp message) is read by AI (Amazon Bedrock, Amazon Nova by default, model id configurable; not Claude) and turned into one draft per property.
- Every draft is shown as a preview with Save / Edit / Cancel. Nothing is saved without confirmation. Edit lets the user change any field.
- Step-by-step entry (/new) asks each field with a skip button. It is the fallback when AI is off or fails.
- /last shows the latest rows. Telegram updates are processed by background jobs.

## WhatsApp

- The same conversation as Telegram, on WhatsApp, through Meta's WhatsApp Cloud API directly (no Twilio or other provider), so replies within the 24-hour window are free.
- Each user links one WhatsApp number from the account page: a one-time `wa.me` link pre-fills `ربط <code>`.
- Up to three choices are reply buttons; longer choices (field list, offer types) are WhatsApp list messages. Meta's webhook signature is checked on every delivery, and a message delivered twice is answered once.
- Saved rows are marked as coming from WhatsApp. Setup: `docs/whatsapp-setup.md`.

## Agent websites (موقعي)

Agreed with Nasser on 2026-11-14.

- Each user can publish a one-page Arabic site (company profile): tagline, about, services, Fal licence number, phone and WhatsApp buttons, email, office address and map link, a main colour and a logo (PNG, JPG or WebP up to 512 KB).
- Their available listings appear on it automatically, showing only offer type, location, area, price, rooms, bathrooms, floors and frontages. Never buyer, seller, broker, plot number, income or notes. Any listing can be hidden.
- Served only at `<name>.aqrgo.com` (wildcard DNS on Cloudflare); `aqrgo.com/s/<name>` redirects there. HTTPS from Cloudflare (proxied wildcard record, SSL Flexible for those hosts); the server routes them with a catch-all kamal-proxy service. Custom domains and property photos (Cloudflare R2) come later. Intended for the paid plan once billing exists.

## Architecture

- Rust + Axum modular monolith (Cargo workspace). Modules: `listings`, `auth`, `telegram` (the bot conversation and the Telegram adapter), `whatsapp` (the WhatsApp adapter), `ai`, `jobs`, `mailer`, `sites`, `push`, `teams` (offices, invites and members), `common`, wired by `app`. Modules talk through public APIs and each owns its own Postgres schema and migrations.
- Server-rendered pages (Askama + a little htmx), plus a JSON API under `/api/v1` with bearer tokens for the iOS and Android apps (see `docs/api.md`).
- PostgreSQL, self-hosted next to the app (not Supabase), with daily backups.
- Background jobs: Postgres-backed queue with retries.
- No Redis for now (Postgres covers current needs).
- Built and deployed by GitHub Actions (never compiled on the server): test, build Docker image to GHCR, SSH to the server, `docker compose up`. The server's shared kamal-proxy provides HTTPS for aqrgo.com and www.aqrgo.com.
- Built test-first (TDD) at agreed seams.

## Phone apps

Agreed with Nasser on 2026-11-15: React Native with Expo, one codebase for iOS and Android, in `mobile/`.

- Same account and rows as the web, through the JSON API (`docs/api.md`). Sign in with the emailed code; the token is kept in the phone's secure storage.
- First version: the table (search, status filter), add / edit / delete, Arabic right to left, lavender design.
- Push notifications are a must (Nasser): every new lead that arrives by Telegram (and WhatsApp) notifies the owner's phones; tapping opens the row.
- Builds, signing and store uploads run on EAS (Expo's build service). Bundle id `com.aqrgo.app`.
- In the app: email code, Google (via the web's OAuth client and a one-time code handed back to `aqrgo://auth`) and Sign in with Apple (required next to Google); paste a lead for the AI to fill the form; delete the account (App Store rule). Privacy policy at `/privacy`.
- Later: offline use.
