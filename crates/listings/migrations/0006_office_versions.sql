-- Runs with search_path = listings.
-- A counter per office that moves on with every added, edited or deleted
-- row. The table page keeps each office's built rows in memory and reuses
-- them only while this number is unchanged, so a change shows on the next
-- load whichever path made it (web, app, Telegram, WhatsApp, imports).
CREATE TABLE office_versions (
    office_id BIGINT PRIMARY KEY,
    version   BIGINT NOT NULL
);

-- SECURITY DEFINER: writes run as `aqrgo_tenant` (row-level security), which
-- may read the counter but not write it directly.
CREATE FUNCTION bump_office_version() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = listings AS $$
BEGIN
    IF TG_OP <> 'DELETE' THEN
        INSERT INTO office_versions AS v (office_id, version) VALUES (NEW.office_id, 1)
        ON CONFLICT (office_id) DO UPDATE SET version = v.version + 1;
    END IF;
    IF TG_OP = 'DELETE' OR (TG_OP = 'UPDATE' AND OLD.office_id <> NEW.office_id) THEN
        INSERT INTO office_versions AS v (office_id, version) VALUES (OLD.office_id, 1)
        ON CONFLICT (office_id) DO UPDATE SET version = v.version + 1;
    END IF;
    RETURN NULL;
END
$$;
REVOKE ALL ON FUNCTION bump_office_version() FROM PUBLIC;

CREATE TRIGGER listings_bump_office_version
    AFTER INSERT OR UPDATE OR DELETE ON listings
    FOR EACH ROW EXECUTE FUNCTION bump_office_version();

GRANT SELECT ON office_versions TO aqrgo_tenant;
