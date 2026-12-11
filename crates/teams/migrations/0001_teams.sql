-- Runs with search_path = teams (see common::db::migrate_module).
-- Offices (tenants). Every person gets a personal office the first time
-- they sign in; its id is their user id, so rows saved before offices
-- existed already belong to it. People join other offices by invite.
CREATE TABLE offices (
    id          BIGINT PRIMARY KEY,
    name        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Who works in which office, and their role there. A person may belong to
-- several offices with a different role in each.
CREATE TABLE memberships (
    user_id     BIGINT NOT NULL,             -- auth user id; no cross-module FK on purpose
    office_id   BIGINT NOT NULL REFERENCES offices (id) ON DELETE CASCADE,
    role        TEXT NOT NULL CHECK (role IN ('owner', 'agent')),
    name        TEXT NOT NULL DEFAULT '',
    email       TEXT NOT NULL DEFAULT '',
    joined_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, office_id)
);
CREATE INDEX memberships_office_idx ON memberships (office_id);
-- One owner per office.
CREATE UNIQUE INDEX memberships_one_owner ON memberships (office_id) WHERE role = 'owner';

-- The office each person is working in now (web, apps and bots alike).
-- Checked against `memberships` on every request; never taken from the client.
CREATE TABLE current_office (
    user_id     BIGINT PRIMARY KEY,
    office_id   BIGINT NOT NULL REFERENCES offices (id) ON DELETE CASCADE
);

-- Emailed invites. The link carries a random token; only its hash is kept.
CREATE TABLE invites (
    id           BIGSERIAL PRIMARY KEY,
    office_id    BIGINT NOT NULL REFERENCES offices (id) ON DELETE CASCADE,
    email        TEXT NOT NULL,               -- lowercase
    token_hash   TEXT NOT NULL UNIQUE,
    expires_at   TIMESTAMPTZ NOT NULL,
    accepted_at  TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX invites_office_idx ON invites (office_id, created_at DESC);
