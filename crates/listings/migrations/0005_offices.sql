-- Runs with search_path = listings.
-- Offices (teams): `owner_id` is now the office the row belongs to (an
-- office's id is its owner's user id, so existing rows need no change), and
-- `added_by` is the person who added it. Rows from before offices were added
-- by their owner.
ALTER TABLE listings ADD COLUMN added_by BIGINT;
UPDATE listings SET added_by = owner_id;
ALTER TABLE listings ALTER COLUMN added_by SET NOT NULL;
-- The name is kept with the row so it still shows after the agent leaves.
ALTER TABLE listings ADD COLUMN added_by_name TEXT NOT NULL DEFAULT '';
