# Offices (tenants) with memberships and Postgres row-level security

Date: 2026-12-11. Status: accepted (Nasser).

## Context

AQRGO started single-user: every row had an `owner_id`. Nasser asked for
teams, then for them to follow a multi-tenant architecture guide: real tenant
records, memberships with a role per tenant, tenant context from the server
only, a database-level guard, and cross-tenant tests.

## Decision

- `teams` owns `offices`, `memberships (user_id, office_id, role)`,
  `current_office` and `invites`. A person's personal office has their user
  id as its id, so existing rows (`owner_id` = user id) were already in the
  right office: the column was renamed `office_id`, nothing moved.
- The office for a request is `current_office`, checked against
  `memberships` by `teams::web::place_in_office`, which fills
  `common::CurrentUser::{office, role}`. Clients can ask to switch; they
  never choose an office unchecked.
- Listings are guarded twice: every query filters by `office_id`, and an RLS
  policy on `listings.listings` allows only `app.office_id`. The compose
  database user is a superuser (superusers skip RLS), so the listings module
  runs its queries as the `aqrgo_tenant` role (`SET LOCAL ROLE`) inside a
  transaction that sets `app.office_id` (`listings::enter_office`).

## Consequences

- Any new listings query must go through `ListingsService` (or call
  `enter_office` itself), or it sees no rows: safe by default.
- Other modules' office-scoped tables (sites) still rely on filters only;
  extend RLS to them when they hold more customer data.
- Restoring one office from backup is not supported yet.
