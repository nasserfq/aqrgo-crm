-- Runs with search_path = teams (see common::db::migrate_module).
-- Offices (teams). Every person has their own office, whose id is their
-- user id, so an office needs no row of its own. An agent who joined
-- someone else's office has a row here; everyone else works in their own.
CREATE TABLE members (
    user_id      BIGINT PRIMARY KEY,          -- one office at a time; auth user id, no cross-module FK
    office_id    BIGINT NOT NULL,             -- the owner's user id
    office_name  TEXT NOT NULL,               -- as the invite named it
    name         TEXT NOT NULL DEFAULT '',
    email        TEXT NOT NULL DEFAULT '',
    joined_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (user_id <> office_id)
);
CREATE INDEX members_office_idx ON members (office_id);

-- Emailed invites. The link carries a random token; only its hash is kept.
CREATE TABLE invites (
    id           BIGSERIAL PRIMARY KEY,
    office_id    BIGINT NOT NULL,
    office_name  TEXT NOT NULL,
    email        TEXT NOT NULL,               -- lowercase
    token_hash   TEXT NOT NULL UNIQUE,
    expires_at   TIMESTAMPTZ NOT NULL,
    accepted_at  TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX invites_office_idx ON invites (office_id, created_at DESC);
