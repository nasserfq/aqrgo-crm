-- Runs with search_path = listings.
-- Offices (tenants): every row belongs to one office and remembers who
-- added it. An office's id is its owner's user id for personal offices, so
-- existing rows already sit in the right office. Rows from before offices
-- were added by that owner.
ALTER TABLE listings RENAME COLUMN owner_id TO office_id;
ALTER TABLE listings ADD COLUMN added_by BIGINT;
UPDATE listings SET added_by = office_id;
ALTER TABLE listings ALTER COLUMN added_by SET NOT NULL;
-- The name is kept with the row so it still shows after the agent leaves.
ALTER TABLE listings ADD COLUMN added_by_name TEXT NOT NULL DEFAULT '';

-- Row-level security: a second wall between offices, under the `WHERE
-- office_id = ...` in every query. The app works on listings as the
-- `aqrgo_tenant` role (`SET LOCAL ROLE`, since its login role is a superuser
-- and superusers skip policies), with `app.office_id` set for the transaction.
-- Without that setting no row is visible.
DO $$
BEGIN
    CREATE ROLE aqrgo_tenant NOLOGIN;
EXCEPTION WHEN duplicate_object OR unique_violation THEN
    NULL; -- roles are per server; another database (or test) made it already
END
$$;
-- Lets the login role switch to it even if it is ever not a superuser.
GRANT aqrgo_tenant TO CURRENT_USER;
GRANT USAGE ON SCHEMA listings TO aqrgo_tenant;
GRANT SELECT, INSERT, UPDATE, DELETE ON listings TO aqrgo_tenant;
GRANT USAGE, SELECT ON SEQUENCE listings_id_seq TO aqrgo_tenant;

ALTER TABLE listings ENABLE ROW LEVEL SECURITY;
CREATE POLICY office_rows ON listings
    USING (office_id = NULLIF(current_setting('app.office_id', true), '')::bigint)
    WITH CHECK (office_id = NULLIF(current_setting('app.office_id', true), '')::bigint);
