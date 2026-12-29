-- Runs with search_path = listings.
-- The one-time key of the web form a row was saved from. Saving the same
-- form again (a second press, or Back and Save) finds the row already made
-- instead of adding it twice.
ALTER TABLE listings ADD COLUMN form_key TEXT;
CREATE UNIQUE INDEX listings_form_key ON listings (office_id, form_key) WHERE form_key IS NOT NULL;
